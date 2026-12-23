//! Races: two copies of one registration, a registration and a deletion of
//! the same manifest, a registration and a revocation of its signing key,
//! an object lost while the gate runs, a renewal and a deletion, and each
//! write of the module and an account deletion.
//!
//! Each test fixes the order with a test hook (`crate::hooks`): it arms a
//! named point, waits until an operation reached it and stops there,
//! starts the other operation, waits until Postgres reports it waiting for
//! a lock, and then releases the first. Where the order must go the other
//! way, the test holds the lock in its own transaction instead. No test
//! sleeps for a fixed time.

use axum::http::StatusCode;
use sqlx::PgPool;
use tokio::task::JoinHandle;
use ws_protocol::{ContentId, KeyId};

use super::common::*;
use super::gated_site;
use crate::env::Env;
use crate::hooks::Point;
use crate::hosted::HostedMedia;
use crate::store;

async fn join<T>(task: JoinHandle<T>) -> T {
    task.await.unwrap_or_else(|err| panic!("{err}"))
}

fn spawn_register(site: &Site, creator: &Creator, envelope: &[u8]) -> JoinHandle<Reply> {
    let site = site.clone();
    let account = creator.account;
    let envelope = envelope.to_vec();
    tokio::spawn(async move { site.register_as(account, &envelope).await })
}

fn spawn_delete(site: &Site, creator: &Creator, id: &str) -> JoinHandle<Reply> {
    let site = site.clone();
    let account = creator.account;
    let id = id.to_owned();
    tokio::spawn(async move { site.delete(account, &id).await })
}

fn spawn_revoke(site: &Site, key_id: KeyId) -> JoinHandle<u64> {
    let site = site.clone();
    tokio::spawn(async move { site.revoke(key_id).await })
}

/// Runs one renewal pass with the site's hooks.
fn spawn_renew(site: &Site, env: Env) -> JoinHandle<store::RenewReport> {
    let site = site.clone();
    tokio::spawn(async move {
        let hosted = site
            .state
            .extension::<HostedMedia>()
            .unwrap_or_else(|| panic!("no hosted storage"));
        let directory = site
            .state
            .key_directory()
            .unwrap_or_else(|| panic!("no key directory"));
        store::renew_due(
            &site.pool,
            directory,
            hosted,
            None,
            store::RENEW_BATCH,
            &env,
        )
        .await
        .unwrap_or_else(|err| panic!("{err:?}"))
    })
}

/// A creator of account 1 and a manifest of one uploaded object.
async fn one_manifest(site: &Site) -> (Creator, Vec<u8>, ContentId) {
    let creator = site.creator(account(1), 1).await;
    let bytes = object(1, 3000);
    let object_id = site.storage.put(&bytes);
    let envelope = creator.manifest(&[&bytes]);
    (creator, envelope, object_id)
}

#[sqlx::test(migrations = false)]
async fn two_copies_of_one_registration_register_it_once(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;

    let gate = gates.arm(Point::RegisterRecorded);
    let first = spawn_register(&site, &quill, &envelope);
    gate.reached().await;
    // The first has written the manifest and not committed. The second
    // waits for the lock of the manifest id.
    site.set_clock(START + 30).await;
    let second = spawn_register(&site, &quill, &envelope);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    let first = join(first).await;
    first.assert_status(StatusCode::CREATED);
    let second = join(second).await;
    second.assert_status(StatusCode::OK);
    assert_eq!(first.body["received_at"], START);
    assert_eq!(second.body, first.body);
    assert_eq!(site.rows().await, 1);
    assert_eq!(site.events("media.manifest_registered").await, 1);
    // The retry ran no gate: only the lease of the first copy.
    let id = ContentId::of(&envelope);
    assert_eq!(site.storage.leases_for(id).len(), 1);
}

#[sqlx::test(migrations = false)]
async fn a_revocation_that_waits_for_a_registration_dates_r_at_its_receipt_time(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    let id = manifest_id(&envelope);

    // The registration holds the shared lock of its key and read the
    // receipt time.
    let gate = gates.arm(Point::RegisterLocked);
    let register = spawn_register(&site, &quill, &envelope);
    gate.reached().await;
    let revoke = spawn_revoke(&site, quill.key_id());
    site.wait_for_lock_waiters(1).await;
    gate.release();

    // The registration commits first, so the revocation reads the same
    // clock: R equals the receipt time. The hub accepted the manifest and
    // no longer serves it.
    let registered = join(register).await;
    registered.assert_status(StatusCode::CREATED);
    assert_eq!(registered.body["received_at"], START);
    assert_eq!(join(revoke).await, START);
    site.read(&id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
    // A retry is now refused: R is at the recorded receipt time.
    site.register(&quill, &envelope)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    // And the renewal stops once the lease is due.
    assert_eq!(site.lease(&id).await.map(|lease| lease.2), Some(true));
    site.set_clock(START + TERM / 2).await;
    let report = site.renew_all_due().await;
    assert_eq!(report.stopped, 1);
    assert_eq!(site.lease(&id).await.map(|lease| lease.2), Some(false));
}

#[sqlx::test(migrations = false)]
async fn a_revocation_later_by_the_clock_leaves_the_manifest_served(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    let id = manifest_id(&envelope);

    let gate = gates.arm(Point::RegisterLocked);
    let register = spawn_register(&site, &quill, &envelope);
    gate.reached().await;
    site.set_clock(START + 1).await;
    let revoke = spawn_revoke(&site, quill.key_id());
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(register).await.assert_status(StatusCode::CREATED);
    assert_eq!(join(revoke).await, START + 1);
    site.read(&id).await.assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_registration_that_waits_for_a_revocation_is_refused(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let (quill, envelope, _) = one_manifest(&site).await;

    // A revocation holds the key's row and has not read the clock yet.
    let mut revocation = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM test_directory.devices WHERE key_id = $1 FOR NO KEY UPDATE")
        .bind(&quill.key_id().as_bytes()[..])
        .execute(&mut *revocation)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let register = spawn_register(&site, &quill, &envelope);
    site.wait_for_lock_waiters(1).await;
    sqlx::query(
        "UPDATE test_directory.devices SET revoked_at = (SELECT value FROM test_directory.clock)
         WHERE key_id = $1",
    )
    .bind(&quill.key_id().as_bytes()[..])
    .execute(&mut *revocation)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    revocation
        .commit()
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    // The registration then sees R, which is at or before its receipt
    // time.
    join(register)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    assert_eq!(site.rows().await, 0);
    assert_eq!(site.events("media.manifest_registered").await, 0);
}

/// A deletion while the first registration of the manifest id holds its
/// lock: the row is not committed, so the deletion finds nothing and
/// answers at once, without waiting for the lock. The registration then
/// commits, and a later deletion deletes it.
#[sqlx::test(migrations = false)]
async fn a_deletion_during_a_registration_finds_nothing_without_waiting(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    let id = manifest_id(&envelope);

    let gate = gates.arm(Point::RegisterRecorded);
    let register = spawn_register(&site, &quill, &envelope);
    gate.reached().await;
    tokio::time::timeout(WAIT_LIMIT, site.delete(quill.account, &id))
        .await
        .unwrap_or_else(|_| panic!("the deletion waited for the registration"))
        .assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
    gate.release();

    join(register).await.assert_status(StatusCode::CREATED);
    site.delete(quill.account, &id)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.register(&quill, &envelope)
        .await
        .assert_refused(StatusCode::CONFLICT, "manifest_deleted");
    assert_eq!(site.lease(&id).await.map(|lease| lease.2), Some(false));
    assert_eq!(site.events("media.manifest_registered").await, 1);
    assert_eq!(site.events("media.manifest_deleted").await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_retry_that_waits_for_a_deletion_of_its_manifest_is_refused(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);

    let gate = gates.arm(Point::DeleteLocked);
    let delete = spawn_delete(&site, &quill, &id);
    gate.reached().await;
    let retry = spawn_register(&site, &quill, &envelope);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(delete).await.assert_status(StatusCode::NO_CONTENT);
    join(retry)
        .await
        .assert_refused(StatusCode::CONFLICT, "manifest_deleted");
    assert_eq!(site.rows().await, 1);
}

/// The owner's deletion holds the manifest id's lock. A deletion of the
/// same id by another account answers `manifest_not_found` at once: its
/// ownership check comes before the lock, so its timing does not depend
/// on what the owner is doing.
#[sqlx::test(migrations = false)]
async fn a_deletion_by_another_account_never_waits_for_the_lock(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let wren = site.creator(account(2), 2).await;

    let gate = gates.arm(Point::DeleteLocked);
    let delete = spawn_delete(&site, &quill, &id);
    gate.reached().await;
    tokio::time::timeout(WAIT_LIMIT, site.delete(wren.account, &id))
        .await
        .unwrap_or_else(|_| panic!("the foreign deletion waited for the lock"))
        .assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
    gate.release();

    join(delete).await.assert_status(StatusCode::NO_CONTENT);
}

/// The provider deletes an object after the hub fetched and verified it
/// and before the lease arrives. The acknowledgement reports it absent,
/// and the hub refuses the manifest (section 8).
#[sqlx::test(migrations = false)]
async fn an_object_lost_after_its_check_fails_the_lease_step(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, object_id) = one_manifest(&site).await;

    let gate = gates.arm(Point::RegisterSigned);
    let register = spawn_register(&site, &quill, &envelope);
    gate.reached().await;
    site.storage.lose(object_id);
    gate.release();

    join(register).await.assert_refused_objects(
        StatusCode::CONFLICT,
        "objects_missing",
        &[object_id],
    );
    assert_eq!(site.rows().await, 0);
    // The object was fetched once, and the provider applied no lease.
    assert_eq!(site.storage.state().fetches, 1);
    assert!(site.storage.leases_for(ContentId::of(&envelope)).is_empty());
    // Uploaded again, the same manifest passes, and the hub does not fetch
    // the object again: its content id and size were verified before.
    site.storage.put(&object(1, 3000));
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(site.storage.state().fetches, 1);
}

/// A renewal holds the manifest id's exclusive lock and delivered its
/// lease.
/// A deletion waits for it, then deletes. The next pass renews nothing.
#[sqlx::test(migrations = false)]
async fn a_deletion_that_waits_for_a_renewal_ends_the_renewals(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, object_id) = one_manifest(&site).await;
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.set_clock(START + TERM / 2).await;

    let gate = gates.arm(Point::RenewDelivered);
    let renew = spawn_renew(&site, site_env(&gates));
    gate.reached().await;
    let delete = spawn_delete(&site, &quill, &id);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    assert_eq!(join(renew).await.renewed, 1);
    join(delete).await.assert_status(StatusCode::NO_CONTENT);
    let manifest = ContentId::of(&envelope);
    assert_eq!(site.storage.leases_for(manifest).len(), 2);
    assert_eq!(
        site.storage.retain_until(object_id),
        Some(START + TERM / 2 + TERM)
    );
    site.set_clock(START + TERM).await;
    assert_eq!(site.renew_all_due().await, store::RenewReport::default());
    assert_eq!(site.storage.leases_for(manifest).len(), 2);
}

/// A deletion holds the manifest id's lock. A renewal that picked the
/// lease before waits for it, then finds the manifest deleted and signs
/// nothing.
#[sqlx::test(migrations = false)]
async fn a_renewal_that_waits_for_a_deletion_signs_no_lease(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.set_clock(START + TERM / 2).await;

    let gate = gates.arm(Point::DeleteLocked);
    let delete = spawn_delete(&site, &quill, &id);
    gate.reached().await;
    let renew = spawn_renew(&site, site_env(&gates));
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(delete).await.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(join(renew).await, store::RenewReport::default());
    assert_eq!(site.storage.leases_for(ContentId::of(&envelope)).len(), 1);
}

/// The ending of the account's holds, after a removal, holds their lock. The
/// renewal after a reversal waits for it, so the ending cannot take back what
/// the renewal gave.
#[sqlx::test(migrations = false)]
async fn a_renewal_waits_for_the_ending_of_its_account_s_holds(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.set_clock(START + TERM / 2).await;

    let mut ending = site.pool.begin().await.unwrap_or_else(|e| panic!("{e}"));
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(store::HOLD_LOCK_CLASS)
        .bind(store::account_lock_key(&quill.account))
        .execute(&mut *ending)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let renew = spawn_renew(&site, site_env(&gates));
    site.wait_for_lock_waiters(1).await;
    ending.commit().await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(join(renew).await.renewed, 1);
}

fn site_env(gates: &std::sync::Arc<super::Gates>) -> Env {
    Env::default().with_hooks(gates.clone())
}

impl Site {
    /// One renewal pass without hooks.
    async fn renew_all_due(&self) -> store::RenewReport {
        self.renew().await
    }
}

/// The hub reads the receipt time after every acknowledgement arrived
/// (section 8), not when it signed the lease: the clock moves while the
/// lease is on its way, and the receipt time is the later reading.
#[sqlx::test(migrations = false)]
async fn the_receipt_time_is_read_after_the_acknowledgement(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    let id = manifest_id(&envelope);

    let gate = gates.arm(Point::RegisterSigned);
    let register = spawn_register(&site, &quill, &envelope);
    gate.reached().await;
    site.set_clock(START + 10).await;
    gate.release();

    let reply = join(register).await;
    assert_eq!(
        reply.assert_status(StatusCode::CREATED)["received_at"],
        START + 10
    );
    // The lease carries the earlier reading it was signed at.
    assert_eq!(
        site.storage.leases_for(ContentId::of(&envelope)),
        vec![(START, START + TERM)]
    );
    assert_eq!(site.lease(&id).await, Some((START, START + TERM, true)));
}

/// The age of a story is checked at the receipt time, after the lease
/// step. A story that was young enough when the hub signed its lease and
/// is 300 seconds old when the acknowledgement arrived is refused.
#[sqlx::test(migrations = false)]
async fn the_age_of_a_story_is_checked_at_the_receipt_time(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 3000);
    let object_id = site.storage.put(&bytes);
    let envelope = quill.manifest_with(&[Item::of(&bytes)], START, Some(START + 3600));

    let gate = gates.arm(Point::RegisterSigned);
    let register = spawn_register(&site, &quill, &envelope);
    gate.reached().await;
    site.set_clock(START + 300).await;
    gate.release();

    join(register)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "expired");
    assert_eq!(site.rows().await, 0);
    // The lease was delivered and ends at the story's expiry time anyway.
    assert_eq!(site.storage.retain_until(object_id), Some(START + 3600));
    // The refusal stored the clock reading it acted on.
    assert_eq!(site.stored_clock().await, START + 300);
}

/// Two renewal passes at once for one due lease. The first holds the
/// manifest's exclusive lock and delivered its lease; the second waits for
/// the lock, then finds the lease renewed and not due. One lease only.
#[sqlx::test(migrations = false)]
async fn a_second_renewal_pass_waits_and_finds_the_lease_renewed(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let due = START + TERM - TERM / 2 - store::RENEW_MARGIN_SECS;
    site.set_clock(due).await;

    let gate = gates.arm(Point::RenewDelivered);
    let first = spawn_renew(&site, site_env(&gates));
    gate.reached().await;
    let second = spawn_renew(&site, site_env(&gates));
    site.wait_for_lock_waiters(1).await;
    gate.release();

    assert_eq!(join(first).await.renewed, 1);
    assert_eq!(join(second).await, store::RenewReport::default());
    assert_eq!(site.storage.leases_for(ContentId::of(&envelope)).len(), 2);
    assert_eq!(
        site.schedule(&id).await,
        Some((due + TERM - TERM / 2 - store::RENEW_MARGIN_SECS, 0))
    );
}

/// The same with a delivery that fails: the first attempt records its
/// failure before it releases the lock, so the second finds the lease not
/// due and delivers nothing. The backoff counts one failure.
#[sqlx::test(migrations = false)]
async fn a_failed_renewal_is_recorded_before_the_next_attempt_runs(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let due = START + TERM - TERM / 2 - store::RENEW_MARGIN_SECS;
    site.set_clock(due).await;
    site.storage.state().failing.push(ContentId::of(&envelope));

    let gate = gates.arm(Point::RenewDelivered);
    let first = spawn_renew(&site, site_env(&gates));
    gate.reached().await;
    let second = spawn_renew(&site, site_env(&gates));
    site.wait_for_lock_waiters(1).await;
    gate.release();

    assert_eq!(join(first).await.failed, 1);
    assert_eq!(join(second).await, store::RenewReport::default());
    assert_eq!(
        site.schedule(&id).await,
        Some((due + store::RENEW_RETRY_MIN_SECS, 1))
    );
    // The stored lease is still the one the provider acknowledged.
    assert_eq!(site.lease(&id).await, Some((START, START + TERM, true)));

    site.storage.state().failing.clear();
    site.set_clock(due + store::RENEW_RETRY_MIN_SECS).await;
    assert_eq!(site.renew_all_due().await.renewed, 1);
}

/// A failure noted after its attempt ended applies only if no other
/// attempt recorded an outcome in between.
#[sqlx::test(migrations = false)]
async fn a_late_failure_note_does_not_undo_a_later_renewal(pool: PgPool) {
    let (site, _) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let seen: i64 = sqlx::query_scalar("SELECT attempt FROM media.leases")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let due = START + TERM - TERM / 2 - store::RENEW_MARGIN_SECS;
    site.set_clock(due).await;
    assert_eq!(site.renew_all_due().await.renewed, 1);
    let renewed = site.schedule(&id).await;

    let directory = site
        .state
        .key_directory()
        .unwrap_or_else(|| panic!("no key directory"));
    store::record_failure(&site.pool, directory, &ContentId::of(&envelope), seen)
        .await
        .unwrap_or_else(|err| panic!("{err:?}"));
    assert_eq!(site.schedule(&id).await, renewed);
}

// Account deletion. A write holds the account's standing, shared, from
// before its first row to its commit; the deletion takes it exclusive.

/// The rows of the media tables, of every account.
async fn media_rows(site: &Site) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM media.manifests)
              + (SELECT count(*) FROM media.manifest_objects)
              + (SELECT count(*) FROM media.leases)
              + (SELECT count(*) FROM media.renditions)
              + (SELECT count(*) FROM media.grants)",
    )
    .fetch_one(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

fn spawn_delete_account(site: &Site, account: ws_protocol::AccountId) -> JoinHandle<()> {
    let site = site.clone();
    tokio::spawn(async move { site.delete_account(account).await })
}

/// A registration holds the account's standing and signed its lease. The
/// account deletion waits for it; the registration delivers its lease and
/// commits, and the erasure that follows removes what it wrote.
#[sqlx::test(migrations = false)]
async fn an_account_deletion_waits_for_a_registration_and_erases_it(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;

    let gate = gates.arm(Point::RegisterSigned);
    let register = spawn_register(&site, &quill, &envelope);
    gate.reached().await;
    let delete = spawn_delete_account(&site, quill.account);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(register).await.assert_status(StatusCode::CREATED);
    join(delete).await;
    assert_eq!(site.rows().await, 1);
    site.run_outbox().await;
    assert!(!site.erasure_pending(quill.account).await);
    assert_eq!(media_rows(&site).await, 0);
    // The renewal finds nothing to renew.
    site.set_clock(START + TERM / 2).await;
    assert_eq!(site.renew_all_due().await, store::RenewReport::default());
}

/// An account deletion holds the account's row. A registration, a grant
/// and a manifest deletion of the account wait for it, and then each is
/// refused with `account_deleted` and writes nothing.
#[sqlx::test(migrations = false)]
async fn writes_that_wait_for_an_account_deletion_are_refused(pool: PgPool) {
    let (site, _gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    let earlier = object(2, 2000);
    site.storage.put(&earlier);
    let registered = quill.manifest(&[&earlier]);
    site.register(&quill, &registered)
        .await
        .assert_status(StatusCode::CREATED);
    let events = site.all_events().await.len();

    let mut tx = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    TestStanding::lock(&mut tx, quill.account).await;
    let register = spawn_register(&site, &quill, &envelope);
    let grant = {
        let site = site.clone();
        let account = quill.account;
        tokio::spawn(async move { site.grant(account, ContentId::of(b"later"), 5, 1, 1).await })
    };
    let delete = spawn_delete(&site, &quill, &manifest_id(&registered));
    site.wait_for_lock_waiters(3).await;
    TestStanding::delete_locked(&mut tx, quill.account).await;
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));

    join(register)
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    join(grant)
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    join(delete)
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    // Only the deletion's own event was added.
    assert_eq!(site.all_events().await.len(), events + 1);
    assert_eq!(site.storage.leases_for(ContentId::of(&envelope)).len(), 0);
    site.run_outbox().await;
    assert_eq!(media_rows(&site).await, 0);
}

/// A manifest deletion holds the account's standing. The account deletion
/// waits for it, and the erasure finds the rest.
#[sqlx::test(migrations = false)]
async fn an_account_deletion_waits_for_a_manifest_deletion(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);

    let gate = gates.arm(Point::DeleteLocked);
    let delete = spawn_delete(&site, &quill, &id);
    gate.reached().await;
    let delete_account = spawn_delete_account(&site, quill.account);
    site.wait_for_lock_waiters(1).await;
    gate.release();

    join(delete).await.assert_status(StatusCode::NO_CONTENT);
    join(delete_account).await;
    site.run_outbox().await;
    assert!(!site.erasure_pending(quill.account).await);
    assert_eq!(media_rows(&site).await, 0);
    // The erasure took the account's events with it.
    assert_eq!(site.events("media.manifest_registered").await, 0);
    assert_eq!(site.events("media.manifest_deleted").await, 0);
}

/// A renewal of a deleted account's manifest holds the manifest id's lock.
/// The erasure waits for it, then removes the lease; the next pass renews
/// nothing.
#[sqlx::test(migrations = false)]
async fn an_erasure_waits_for_a_renewal_and_ends_the_renewals(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let (quill, envelope, _) = one_manifest(&site).await;
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.set_clock(START + TERM / 2).await;
    site.delete_account(quill.account).await;

    let gate = gates.arm(Point::RenewLocked);
    let renew = spawn_renew(&site, site_env(&gates));
    gate.reached().await;
    let erase = {
        let pool = site.pool.clone();
        let account = quill.account;
        tokio::spawn(async move {
            store::erase(&pool, &account)
                .await
                .unwrap_or_else(|err| panic!("{err:?}"));
        })
    };
    site.wait_for_lock_waiters(1).await;
    gate.release();

    // The renewal finds the account's keys gone and stops the lease.
    assert_eq!(join(renew).await.stopped, 1);
    join(erase).await;
    assert_eq!(media_rows(&site).await, 0);
    site.set_clock(START + TERM).await;
    assert_eq!(site.renew_all_due().await, store::RenewReport::default());
}
